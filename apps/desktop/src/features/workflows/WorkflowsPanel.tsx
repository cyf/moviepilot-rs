import { LoaderCircle, Plus, Trash2, X } from 'lucide-react'
import { createElement } from 'react'
import WorkflowBuiltinEditor from '@/features/workflows/WorkflowBuiltinEditor'
import WorkflowConnectionEditor from '@/features/workflows/WorkflowConnectionEditor'
import WorkflowDataEditor from '@/features/workflows/WorkflowDataEditor'
import WorkflowGraph from '@/features/workflows/WorkflowGraphPanel'
import WorkflowMediaActionEditor from '@/features/workflows/WorkflowMediaActionEditor'
import WorkflowNodeEditor from '@/features/workflows/WorkflowNodeEditor'
import WorkflowResourceActionEditor from '@/features/workflows/WorkflowResourceActionEditor'
import WorkflowRunView from '@/features/workflows/WorkflowRunView'
import WorkflowTransferPanel from '@/features/workflows/WorkflowTransferPanel'
import WorkflowTriggerEditor from '@/features/workflows/WorkflowTriggerEditor'
import WorkflowWebhooksPanel from '@/features/workflows/WorkflowWebhooksPanel'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type {
  PluginManifest,
  StorageRoot,
  Workflow,
  WorkflowAction,
  WorkflowDecision,
  WorkflowNode,
  WorkflowResolution,
  WorkflowRun,
  WorkflowRunPage,
  WorkflowRuntime,
  WorkflowTrigger,
} from '@/shared/api/generated'
import {
  DEFAULT_WORKFLOW_DOWNLOAD_POLICY,
  DEFAULT_WORKFLOW_RESOURCE_FILTER,
  DEFAULT_WORKFLOW_RESOURCE_SEARCH,
  DEFAULT_WORKFLOW_SUBSCRIPTION,
} from '@/shared/api/generated'
import {
  afterRender,
  component,
  derived,
  desktopStrings,
  elementRef,
  state as observableState,
} from '@/shared/controller'
import { forwardEvent } from '@/shared/form-controls'
import { builtinFields } from './WorkflowBuiltinFields'
import { WorkflowList } from './WorkflowList'

const WorkflowsPanel = component<{ revision: number }>((scope, props) => {
  const { t, locale } = desktopStrings()
  const workflows = observableState<Workflow[]>([]),
    runtime = observableState<WorkflowRuntime[]>([]),
    history = observableState<WorkflowRunPage>({ items: [], page: 1, total: 0, pages: 0 }),
    plugins = observableState<PluginManifest[]>([])
  const filter = observableState(''),
    busy = observableState(new Set<string>()),
    errorDetail = observableState<unknown>(null),
    localError = observableState(''),
    pluginError = observableState<unknown>(null)
  const draft = observableState<Workflow | null>(null),
    selectedId = observableState<string | null>(null),
    selectedSnapshot = observableState<WorkflowRun | null>(null)
  const editor = elementRef<HTMLDialogElement | null>(null),
    details = elementRef<HTMLDialogElement | null>(null),
    params = observableState<Record<string, string>>({}),
    decisions = observableState<Record<string, WorkflowResolution | ''>>({})
  const mediaLists = observableState<Record<string, string>>({})
  const storageRoots = observableState<StorageRoot[]>([])
  const storageRootsError = observableState<unknown>(null)
  let generation = 0,
    historyGeneration = 0,
    counter = 0,
    disposed = false
  const clone = <T,>(value: T): T => JSON.parse(JSON.stringify(value)) as T
  const error = derived(() =>
    localError.value ? t(localError.value) : errorDetail.value ? errorMessage(errorDetail.value) : '',
  )
  const selected = derived(
    () => selectedSnapshot.value ?? history.value.items.find((run) => run.id === selectedId.value),
  )
  const actionKinds: WorkflowAction['kind'][] = [
    'fetch_media',
    'fetch_media_charts',
    'filter_media',
    'add_subscriptions',
    'search_resources',
    'filter_resources',
    'download_resources',
    'search_subscriptions',
    'process_rss',
    'fetch_rss',
    'reconcile_downloads',
    'fetch_downloads',
    'await_downloads',
    'organize_downloads',
    'organize_intake',
    'transfer_storage',
    'scan_storage',
    'scan_storage_changes',
    'recognize_storage',
    'preview_storage_organization',
    'organize_storage',
    'scrape_webdav',
    'scrape_library_files',
    'scan_library',
    'refresh_media_server',
    'notify',
    'notify_workflow_result',
    'notify_workflow_default',
    'note',
    'wait',
    'invoke_plugin',
  ]
  const requiredReviews = derived(
    () => selected.value?.nodes.filter((node) => ['failed', 'interrupted'].includes(node.state)) ?? [],
  )
  const reviewed = derived(() => requiredReviews.value.every((node) => !!decisions.value[node.node_id]))
  const reviewable = derived(
    () => selected.value && ['failed', 'interrupted', 'cancelled'].includes(selected.value.state),
  )
  const working = (key: string) => busy.value.has(key)
  const label = (node: WorkflowNode | undefined, index: number) =>
    node ? node.name || `${index + 1}. ${t(`action_${node.action.kind}`)}` : String(index + 1)
  const date = (value: string | null) => (value ? new Date(value).toLocaleString(locale.value) : t('emptyValue'))
  function triggerLabel(trigger: WorkflowTrigger) {
    if (trigger.kind === 'webhook') return t('workflowWebhook')
    return trigger.kind === 'event' || trigger.kind === 'filtered_event'
      ? t(`event_${trigger.event}`)
      : t(
          trigger.kind === 'manual'
            ? 'workflowManual'
            : trigger.kind === 'interval'
              ? 'workflowInterval'
              : 'workflowCron',
        )
  }
  async function task(key: string, fn: () => Promise<void>) {
    if (working(key)) return
    busy.value.add(key)
    errorDetail.value = null
    localError.value = ''
    try {
      await fn()
    } catch (error) {
      errorDetail.value = error
    } finally {
      busy.value.delete(key)
    }
  }
  async function loadHistory(page = history.value.page) {
    const current = ++historyGeneration
    const value = await api({ type: 'workflow_runs', args: { workflow_id: filter.value || null, page } })
    if (current === historyGeneration && !disposed) {
      history.value = value
      if (selectedId.value) {
        const id = selectedId.value
        const run = await api({ type: 'workflow_run', args: { id } })
        if (current === historyGeneration && selectedId.value === id) selectedSnapshot.value = run
      }
    }
  }
  async function load() {
    if (!desktop) return
    const current = ++generation
    try {
      const [definitions, schedules] = await Promise.all([
        api({ type: 'workflows' }),
        api({ type: 'workflow_runtime' }),
      ])
      if (current === generation && !disposed) {
        workflows.value = definitions
        runtime.value = schedules
      }
      await loadHistory()
    } catch (error) {
      if (current === generation && !disposed) errorDetail.value = error
    }
  }
  async function loadPlugins() {
    try {
      plugins.value = await api({ type: 'plugins' })
      pluginError.value = null
    } catch (error) {
      pluginError.value = error
    }
  }
  function freshAction(kind: WorkflowAction['kind']): WorkflowAction {
    if (kind === 'search_resources') return { kind, request: clone(DEFAULT_WORKFLOW_RESOURCE_SEARCH) }
    if (kind === 'filter_resources') return { kind, resources: [], filter: clone(DEFAULT_WORKFLOW_RESOURCE_FILTER) }
    if (kind === 'download_resources') return { kind, resources: [], policy: clone(DEFAULT_WORKFLOW_DOWNLOAD_POLICY) }
    if (kind === 'organize_downloads') return { kind, task_ids: [] }
    if (kind === 'organize_intake') return { kind, entries: [] }
    if (kind === 'transfer_storage') return { kind, review: null }
    if (kind === 'scan_storage' || kind === 'scan_storage_changes') return { kind, request: null }
    if (kind === 'recognize_storage') return { kind, files: [] }
    if (kind === 'preview_storage_organization') return { kind, files: [], target: null }
    if (kind === 'organize_storage') return { kind, files: [], target: null }
    if (kind === 'scrape_webdav') return { kind, files: [], artwork: false }
    if (kind === 'scrape_library_files') return { kind, batch_id: '', item_ids: [] }
    if (kind === 'fetch_downloads') return { kind, task_ids: [], wait_seconds: 0 }
    if (kind === 'await_downloads') return { kind, task_ids: [], wait_seconds: 3600 }
    if (kind === 'fetch_rss')
      return { kind, feed_id: '', max_items: 25, match_media: false, request: rssRequestDefaults() }
    if (kind === 'notify_workflow_result') return { kind, channel_ids: [] }
    if (kind === 'notify_workflow_default') return { kind }
    if (kind === 'note') return { kind, text: '' }
    if (kind === 'fetch_media_charts')
      return { kind, charts: ['recommend/tmdb_movies', 'recommend/tmdb_tvs?with_original_language=zh|en|ja|ko'] }
    if (kind === 'fetch_media')
      return {
        kind,
        request: {
          kind: 'movie',
          source: 'trending',
          query: '',
          page: 1,
          year: null,
          genre_ids: [],
          sort: 'popularity',
          reference_id: null,
        },
        max_pages: 1,
        max_items: 20,
      }
    if (kind === 'filter_media') return { kind, medias: [], filter: { kind: null, min_rating: null, year: null } }
    if (kind === 'add_subscriptions') return { kind, medias: [], policy: clone(DEFAULT_WORKFLOW_SUBSCRIPTION) }
    if (kind === 'notify') return { kind, message: '' }
    if (kind === 'wait') return { kind, seconds: 5 }
    if (kind === 'invoke_plugin')
      return {
        kind,
        plugin_id: plugins.value[0]?.id ?? '',
        method: plugins.value[0]?.capabilities[0] ?? '',
        params: {},
      }
    return { kind }
  }
  function newNode(id: string, action: WorkflowAction): WorkflowNode {
    return {
      id,
      name: '',
      action,
      join: 'all',
      fail_policy: 'stop',
      max_attempts: 1,
      retry_delay_seconds: 0,
      when: '',
      inputs: {},
    }
  }
  function addAction() {
    if (!draft.value) return
    const node = newNode(`action-${++counter}-${Date.now().toString(36)}`, freshAction('notify'))
    draft.value.nodes.push(node)
    params.value[node.id] = '{}'
    mediaLists.value[node.id] = '[]'
  }
  function monitorFolder() {
    const scan = newNode('scan', freshAction('scan_storage_changes'))
    const organize = newNode('organize', freshAction('organize_storage'))
    organize.inputs.files = 'outputs["scan"].files'
    void edit({
      id: '',
      name: t('workflowMonitorFolder'),
      enabled: true,
      steps: [],
      nodes: [scan, organize],
      edges: [{ source: scan.id, target: organize.id, condition: 'success' }],
      trigger: { kind: 'interval', minutes: 15 },
      revision: 0,
    })
  }
  function setAction(node: WorkflowNode, kind: WorkflowAction['kind']) {
    node.action = freshAction(kind)
    node.inputs = {}
    node.max_attempts = 1
    node.retry_delay_seconds = 0
    if (node.timing) node.timing.retry_backoff = null
    params.value[node.id] = '{}'
    mediaLists.value[node.id] = '[]'
  }
  function removeAction(id: string) {
    if (!draft.value) return
    draft.value.nodes = draft.value.nodes.filter((node) => node.id !== id)
    draft.value.edges = draft.value.edges.filter((edge) => edge.source !== id && edge.target !== id)
  }
  function addConnection() {
    if (!draft.value || draft.value.nodes.length < 2) return
    draft.value.edges.push({ source: draft.value.nodes[0].id, target: draft.value.nodes[1].id, condition: 'success' })
  }
  type TriggerKind = Exclude<WorkflowTrigger['kind'], 'filtered_event'>

  function setTrigger(kind: TriggerKind) {
    if (draft.value)
      draft.value.trigger =
        kind === 'interval'
          ? { kind, minutes: 60 }
          : kind === 'cron'
            ? { kind, expression: '0 3 * * *' }
            : kind === 'event'
              ? { kind, event: 'download_completed' }
              : kind === 'webhook'
                ? { kind, webhook_id: crypto.randomUUID() }
                : { kind }
  }
  function rssRequestDefaults() {
    return { timeout_seconds: null, content_type: null, referer: null, user_agent: null, direct: false }
  }
  async function edit(value?: Workflow) {
    draft.value = value
      ? clone(value)
      : { id: '', name: '', enabled: true, steps: [], nodes: [], edges: [], trigger: { kind: 'manual' }, revision: 0 }
    for (const node of draft.value.nodes) {
      node.when ??= ''
      node.inputs ??= {}
      if (node.action.kind === 'fetch_rss') node.action.request = { ...rssRequestDefaults(), ...node.action.request }
      if (node.action.kind === 'download_resources')
        node.action.policy = { ...clone(DEFAULT_WORKFLOW_DOWNLOAD_POLICY), ...node.action.policy }
    }
    params.value = Object.fromEntries(
      draft.value.nodes
        .filter((node) => node.action.kind === 'invoke_plugin')
        .map((node) => [
          node.id,
          JSON.stringify(node.action.kind === 'invoke_plugin' ? node.action.params : {}, null, 2),
        ]),
    )
    mediaLists.value = Object.fromEntries(
      draft.value.nodes.map((node) => [
        node.id,
        JSON.stringify(
          'medias' in node.action
            ? node.action.medias
            : 'resources' in node.action
              ? node.action.resources
              : node.action.kind === 'search_resources'
                ? node.action.request.medias
                : [],
          null,
          2,
        ),
      ]),
    )
    errorDetail.value = null
    localError.value = ''
    await afterRender()
    editor.value?.showModal()
    if (desktop) void loadPlugins()
  }

  async function loadStorageRoots() {
    try {
      storageRoots.value = await api({ type: 'storage_roots' })
      storageRootsError.value = null
    } catch (error) {
      storageRootsError.value = error
    }
  }

  function storageSources(node: WorkflowNode) {
    return (draft.value?.nodes ?? []).filter(
      (candidate) =>
        ['scan_storage', 'scan_storage_changes', 'organize_storage'].includes(candidate.action.kind) &&
        draft.value?.edges.some((edge) => edge.source === candidate.id && edge.target === node.id),
    )
  }

  scope.watch(
    () =>
      draft.value?.nodes.some(({ action }) =>
        ['scan_storage', 'scan_storage_changes', 'organize_storage'].includes(action.kind),
      ),
    (hasScan) => {
      if (desktop && hasScan) void loadStorageRoots()
    },
  )
  async function save() {
    await task('save', async () => {
      if (!draft.value) return
      const value = clone(draft.value)
      for (const node of value.nodes) {
        if (!node.concurrency_key) delete node.concurrency_key
      }
      for (const node of value.nodes)
        if (node.action.kind === 'invoke_plugin') {
          try {
            node.action.params = JSON.parse(params.value[node.id] ?? '{}')
          } catch {
            localError.value = 'workflowJsonError'
            return
          }
        }
      for (const node of value.nodes)
        if ((node.action.kind === 'filter_media' || node.action.kind === 'add_subscriptions') && !node.inputs.medias) {
          try {
            const medias: unknown = JSON.parse(mediaLists.value[node.id] ?? '[]')
            if (!Array.isArray(medias)) throw new Error()
            node.action.medias = medias
          } catch {
            localError.value = 'workflowMediaJsonError'
            return
          }
        }
      for (const node of value.nodes) {
        try {
          if (node.action.kind === 'search_resources' && !node.inputs.request && !node.inputs.medias) {
            const items = JSON.parse(mediaLists.value[node.id] ?? '[]')
            if (!Array.isArray(items)) throw new Error()
            node.action.request.medias = items
          }
          if (
            (node.action.kind === 'filter_resources' || node.action.kind === 'download_resources') &&
            !node.inputs.resources
          ) {
            const items = JSON.parse(mediaLists.value[node.id] ?? '[]')
            if (!Array.isArray(items)) throw new Error()
            node.action.resources = items
          }
        } catch {
          localError.value = 'workflowResourceJsonError'
          return
        }
      }
      await api({ type: 'save_workflow', args: { workflow: value } })
      editor.value?.close()
      await load()
    })
  }
  async function toggle(workflow: Workflow) {
    await task(workflow.id, async () => {
      await api({ type: 'save_workflow', args: { workflow: { ...workflow, enabled: !workflow.enabled } } })
      await load()
    })
  }
  async function remove(workflow: Workflow) {
    if (!window.confirm(t('confirmRemove'))) return
    await task(workflow.id, async () => {
      await api({ type: 'delete_workflow', args: { id: workflow.id } })
      await load()
    })
  }
  async function showRun(run: WorkflowRun) {
    selectedId.value = run.id
    selectedSnapshot.value = run
    decisions.value = {}
    errorDetail.value = null
    localError.value = ''
    await afterRender()
    details.value?.showModal()
    try {
      const value = await api({ type: 'workflow_run', args: { id: run.id } })
      if (selectedId.value === run.id) selectedSnapshot.value = value
    } catch (error) {
      errorDetail.value = error
    }
  }
  async function start(workflow: Workflow) {
    await task(workflow.id, async () => {
      const run = await api({ type: 'start_workflow', args: { id: workflow.id } })
      await load()
      await showRun(run)
    })
  }
  async function stop(run: WorkflowRun) {
    await task('stop', async () => {
      await api({ type: 'cancel_job', args: { id: run.id } })
      await load()
    })
  }
  async function resume(run: WorkflowRun) {
    if (!reviewed.value || !window.confirm(t('workflowReviewConfirm'))) return
    await task('resume', async () => {
      const choices: WorkflowDecision[] = requiredReviews.value.map((node) => ({
        node_id: node.node_id,
        resolution: decisions.value[node.node_id] as WorkflowResolution,
      }))
      selectedSnapshot.value = await api({ type: 'resume_workflow', args: { id: run.id, decisions: choices } })
      decisions.value = {}
      await load()
    })
  }
  async function abandon(run: WorkflowRun) {
    if (!window.confirm(t('workflowCloseConfirm'))) return
    await task('abandon', async () => {
      await api({ type: 'abandon_workflow', args: { id: run.id } })
      details.value?.close()
      await load()
    })
  }
  scope.watch(
    () => props.revision,
    () => void load(),
    { immediate: true },
  )
  scope.watch(filter, () => void task('history', () => loadHistory(1)))
  const renderContent = () => {
    const language = locale.value
    const busyKeys = new Set(busy.value)
    return createElement(WorkflowList, {
      workflows: workflows.value,
      runtime: runtime.value,
      history: history.value,
      filter: filter.value,
      error: !draft.value && !selectedId.value ? error.value : '',
      working: (key) => busyKeys.has(key),
      date,
      triggerLabel,
      commands: {
        monitor: monitorFolder,
        edit,
        start,
        toggle,
        remove,
        viewRun: showRun,
        filter: (id) => {
          filter.value = id
        },
        paginate: (page) => void task('history', () => loadHistory(page)),
      },
      t: (key, params = {}) => t(key, params, { locale: language }),
    })
  }
  const timer = setInterval(() => {
    if (desktop && !document.hidden && history.value.items.some((run) => ['queued', 'running'].includes(run.state)))
      void load()
  }, 2000)
  scope.dispose(() => {
    disposed = true
    generation++
    historyGeneration++
    clearInterval(timer)
    editor.value?.close()
    details.value?.close()
  })
  return () => {
    const renderedWorkflows = workflows.value
    const renderedDraft = draft.value
    const renderedEditor = editor.value
    const renderedPlugins = plugins.value
    const renderedStorageRoots = storageRoots.value
    const renderedStorageRootsError = storageRootsError.value
    const renderedParams = params.value
    const renderedMediaLists = mediaLists.value
    const renderedPluginError = pluginError.value
    const renderedError = error.value
    const renderedSelected = selected.value
    const renderedBusy = busy.value
    const renderedDecisions = decisions.value
    const renderedReviewable = reviewable.value
    const renderedReviewed = reviewed.value
    const renderedDetails = details.value
    return (
      <>
        <div>{renderContent()}</div>
        <WorkflowTransferPanel workflows={renderedWorkflows} onRefresh={load} />
        <WorkflowWebhooksPanel workflows={renderedWorkflows} revision={props.revision} />
        <dialog
          ref={editor.attach}
          aria-label={t(renderedDraft?.id ? 'workflowEdit' : 'newWorkflow')}
          onClose={() => {
            draft.value = null
            errorDetail.value = null
            localError.value = ''
          }}
          className={'modal library-dialog workflow-dialog workflow-editor-dialog'}
        >
          {renderedDraft ? (
            <form
              onSubmit={($event) => {
                $event.preventDefault()
                forwardEvent(save, $event)
              }}
              className={'workflow-editor-form'}
            >
              <header className={'workflow-editor-title'}>
                <h2>{t(renderedDraft.id ? 'workflowEdit' : 'newWorkflow')}</h2>
                <button
                  type={'button'}
                  aria-label={t('close')}
                  onClick={() => {
                    renderedEditor?.close()
                  }}
                  className={'icon-button'}
                >
                  <X size={20} />
                </button>
              </header>
              <div className={'workflow-editor-content'}>
                <WorkflowTriggerEditor draft={renderedDraft} onSetKind={setTrigger} />
                {renderedDraft.nodes.length ? <WorkflowGraph workflow={renderedDraft} /> : null}
                <section className={'workflow-editor-actions'}>
                  <div className={'section-heading'}>
                    <h3>{t('workflowActions')}</h3>
                    <button
                      type={'button'}
                      disabled={renderedDraft.nodes.length >= 64}
                      onClick={($event) => {
                        forwardEvent(addAction, $event)
                      }}
                      className={'text-button'}
                    >
                      <Plus size={15} />
                      {t('workflowAddAction')}
                    </button>
                  </div>
                  {renderedDraft.nodes.map((node, index) => (
                    <article key={node.id} className={'workflow-action-editor'}>
                      <div className={'section-heading'}>
                        <h3>{t('workflowActionNumber', { number: index + 1 })}</h3>
                        <button
                          type={'button'}
                          aria-label={t('remove')}
                          onClick={() => {
                            removeAction(node.id)
                          }}
                          className={'icon-button danger'}
                        >
                          <Trash2 size={16} />
                        </button>
                      </div>
                      <WorkflowNodeEditor
                        node={node}
                        kinds={actionKinds}
                        onSetKind={($event) => {
                          setAction(node, $event)
                        }}
                      />
                      {builtinFields.has(node.action.kind) ? (
                        <WorkflowBuiltinEditor
                          key={node.action.kind}
                          node={node}
                          plugins={renderedPlugins}
                          roots={renderedStorageRoots}
                          rootsError={renderedStorageRootsError ? errorMessage(renderedStorageRootsError) : ''}
                          sources={node.action.kind === 'organize_storage' ? storageSources(node) : []}
                          onRetry={loadStorageRoots}
                          params={renderedParams[node.id]}
                          onParamsChange={(value) => {
                            renderedParams[node.id] = value
                          }}
                        />
                      ) : null}
                      {['fetch_media', 'fetch_media_charts', 'filter_media', 'add_subscriptions'].includes(
                        node.action.kind,
                      ) ? (
                        <WorkflowMediaActionEditor
                          workflow={renderedDraft}
                          node={node}
                          mediaJson={renderedMediaLists[node.id]}
                          onMediaJsonChange={(value) => {
                            renderedMediaLists[node.id] = value
                          }}
                        />
                      ) : null}
                      {['search_resources', 'filter_resources', 'download_resources'].includes(node.action.kind) ? (
                        <WorkflowResourceActionEditor
                          key={node.action.kind}
                          workflow={renderedDraft}
                          node={node}
                          dataJson={renderedMediaLists[node.id]}
                          onDataJsonChange={(value) => {
                            renderedMediaLists[node.id] = value
                          }}
                        />
                      ) : null}
                      <WorkflowDataEditor node={node} />
                    </article>
                  ))}
                </section>
                <p className={'helper'}>{t('workflowRetryHint')}</p>
                <WorkflowConnectionEditor
                  draft={renderedDraft}
                  labels={renderedDraft.nodes.map(label)}
                  onAdd={addConnection}
                />
                {renderedPluginError ? <p className={'helper'}>{errorMessage(renderedPluginError)}</p> : null}
                {renderedError ? (
                  <div role={'alert'} className={'modal-error'}>
                    {renderedError}
                  </div>
                ) : null}
              </div>
              <div className={'modal-actions workflow-editor-footer'}>
                <button
                  type={'button'}
                  onClick={() => {
                    renderedEditor?.close()
                  }}
                  className={'button secondary'}
                >
                  {t('cancel')}
                </button>
                <button
                  type={'submit'}
                  disabled={working('save') || !renderedDraft.nodes.length}
                  className={'button primary'}
                >
                  {working('save') ? <LoaderCircle size={16} className={'spin'} /> : null}
                  {t('workflowSave')}
                </button>
              </div>
            </form>
          ) : null}
        </dialog>
        <dialog
          ref={details.attach}
          aria-label={t('workflowRunDetails')}
          onClose={() => {
            selectedId.value = null
            selectedSnapshot.value = null
            errorDetail.value = null
            localError.value = ''
          }}
          className={'modal library-dialog workflow-dialog workflow-editor-dialog'}
        >
          {renderedSelected ? (
            <WorkflowRunView
              run={renderedSelected}
              trigger={triggerLabel(renderedSelected.trigger)}
              error={renderedError}
              busy={renderedBusy}
              decisions={renderedDecisions}
              reviewable={!!renderedReviewable}
              reviewed={renderedReviewed}
              onClose={() => {
                renderedDetails?.close()
              }}
              onAbandon={() => {
                abandon(renderedSelected)
              }}
              onResume={() => {
                resume(renderedSelected)
              }}
              onStop={() => {
                stop(renderedSelected)
              }}
              onResolve={(id, value) => (renderedDecisions[id] = value)}
            />
          ) : null}
        </dialog>
      </>
    )
  }
})
export default WorkflowsPanel
