import { createElement } from 'react'
import { createPortal } from 'react-dom'
import PluginElement from '@/features/plugins/PluginElement'
import { api, errorMessage } from '@/shared/api/client'
import type { PluginDashboardMeta, PluginInfo, PluginUiSnapshot, PluginUiView } from '@/shared/api/generated'
import { PluginContribution } from './PluginContribution'
import './PluginContributionDialog.css'
import { component, derived, desktopStrings, state as observableState, shallowState } from '@/shared/controller'

const PluginContributionDialog = component<
  { plugin: PluginInfo | null; view: PluginUiView } & { onClose?: (...args: []) => unknown } & {
    onSaved?: (...args: []) => unknown
  }
>((scope, props) => {
  const { t } = desktopStrings()
  const snapshot = observableState<PluginUiSnapshot | null>(null)
  const model = observableState<Record<string, unknown>>({}),
    secrets = observableState<Record<string, string | null>>({})
  const dashboards = observableState<PluginDashboardMeta[]>([]),
    dashboardKey = observableState('')
  const loading = observableState(false),
    saving = observableState(false),
    acting = observableState(false),
    failure = observableState<unknown>(null)
  const title = derived(() =>
    t(props.view === 'form' ? 'pluginSettings' : props.view === 'dashboard' ? 'pluginDashboard' : 'pluginPage'),
  )
  const dashboardHostStyle = derived(() => {
    const cols = snapshot.value?.cols
    if (props.view !== 'dashboard' || !cols) return undefined
    const span = Math.min(12, Math.max(1, cols.cols ?? cols.md ?? 12))
    const md = Math.min(12, Math.max(1, cols.md ?? span))
    return {
      '--plugin-dashboard-cols': String(span),
      '--plugin-dashboard-cols-md': String(md),
      width: `min(${((span / 12) * 58).toFixed(2)}rem, calc(100vw - 2rem))`,
    } as Record<string, string>
  })
  let generation = 0
  function discard() {
    generation++
    snapshot.value = null
    model.value = {}
    secrets.value = {}
    dashboards.value = []
    dashboardKey.value = ''
    failure.value = null
    props.onClose?.()
  }
  async function load() {
    const plugin = props.plugin
    if (!plugin || saving.value) return
    const current = ++generation
    loading.value = true
    failure.value = null
    snapshot.value = null
    secrets.value = {}
    try {
      let key = ''
      if (props.view === 'dashboard') {
        const meta = await api({ type: 'list_plugin_dashboards', args: { id: plugin.id } })
        if (current !== generation) return
        dashboards.value = meta
        if (!dashboardKey.value && meta.length) dashboardKey.value = meta[0]?.key ?? ''
        if (dashboardKey.value && !meta.some((item) => item.key === dashboardKey.value))
          dashboardKey.value = meta[0]?.key ?? ''
        key = dashboardKey.value
      } else {
        dashboards.value = []
        dashboardKey.value = ''
      }
      const value = await api({
        type: 'plugin_ui',
        args: { id: plugin.id, view: props.view, key },
      })
      if (current !== generation) return
      snapshot.value = value
      model.value =
        value.model && typeof value.model === 'object' && !Array.isArray(value.model) ? { ...value.model } : {}
    } catch (error) {
      if (current === generation) failure.value = error
    } finally {
      if (current === generation) loading.value = false
    }
  }
  function selectDashboard(key: string) {
    if (dashboardKey.value === key || loading.value || saving.value || acting.value) return
    dashboardKey.value = key
    void load()
  }
  async function save() {
    const value = snapshot.value
    if (!value || saving.value || acting.value || props.view !== 'form') return
    const current = generation
    saving.value = true
    failure.value = null
    const edits = Object.fromEntries(Object.entries(secrets.value).filter(([, value]) => value !== ''))
    try {
      await api({
        type: 'save_plugin_ui',
        args: {
          update: {
            plugin_id: value.plugin_id,
            installation_revision: value.installation_revision,
            revision: value.revision,
            schema_revision: value.schema_revision,
            model: { ...model.value },
            secrets: edits,
          },
        },
      })
      if (current !== generation) return
      secrets.value = {}
      props.onSaved?.()
      saving.value = false
      discard()
    } catch (error) {
      if (current === generation) failure.value = error
    } finally {
      if (current === generation) saving.value = false
    }
  }
  async function runAction(apiPath: string, method: string, params: Record<string, unknown>) {
    const value = snapshot.value
    const plugin = props.plugin
    if (!value || !plugin || saving.value || acting.value || loading.value) return
    const current = generation
    acting.value = true
    failure.value = null
    try {
      await api({
        type: 'invoke_plugin_api',
        args: {
          request: {
            id: plugin.id,
            api: apiPath,
            method,
            params,
          },
        },
      })
      if (current !== generation) return
      // Page reload bumps generation; always clear acting after this invocation finishes.
      if (props.view === 'page') await load()
    } catch (error) {
      if (current === generation) failure.value = error
    } finally {
      acting.value = false
    }
  }
  scope.watch(
    () => [props.plugin, props.view],
    () => {
      if (!props.plugin) {
        generation++

        return
      }

      void load()
    },
    { immediate: true },
  )
  scope.dispose(() => {
    generation++
    secrets.value = {}
  })

  const contributionHost = shallowState<HTMLDivElement | null>(null)
  const setHost = (node: HTMLDivElement | null) => {
    contributionHost.value = node
  }

  const renderContent = () =>
    createElement(PluginContribution, {
      open: !!props.plugin,
      title: title.value,
      name: props.plugin?.manifest?.name ?? props.plugin?.id ?? '',
      isForm: props.view === 'form',
      loading: loading.value,
      saving: saving.value,
      acting: acting.value,
      ready: snapshot.value?.render_mode === 'vuetify',
      error: failure.value ? errorMessage(failure.value) : '',
      unsupported: snapshot.value?.unsupported ?? [],
      dashboards: dashboards.value,
      dashboardKey: dashboardKey.value,
      style: dashboardHostStyle.value,
      host: setHost,
      choose: selectDashboard,
      close: discard,
      save,
      reload: load,
      t,
    })
  return () => {
    const renderedContributionHost = contributionHost.value
    const renderedSnapshot = snapshot.value
    const renderedSaving = saving.value
    const renderedActing = acting.value
    const renderedModel = model.value
    const renderedSecrets = secrets.value
    const renderedView = props.view
    return (
      <>
        <div className={'shell-component'} data-screen-plugin-contribution-dialog={''}>
          {renderContent()}
        </div>
        {renderedContributionHost && renderedSnapshot?.render_mode === 'vuetify'
          ? createPortal(
              <fieldset
                disabled={renderedSaving || renderedActing}
                className={'plugin-ui-fields'}
                data-screen-plugin-contribution-dialog={''}
              >
                <PluginElement
                  element={renderedSnapshot.elements}
                  model={renderedModel}
                  secrets={renderedSecrets}
                  savedSecrets={renderedSnapshot.secrets}
                  readonly={renderedSaving || renderedView === 'page' || renderedView === 'dashboard'}
                  busy={renderedActing}
                  onChange={(key, value) => (renderedModel[key] = value)}
                  onSecret={(key, value) => (renderedSecrets[key] = value)}
                  onAction={runAction}
                />
              </fieldset>,
              renderedContributionHost,
            )
          : null}
      </>
    )
  }
})
export default PluginContributionDialog
