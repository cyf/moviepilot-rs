import { createElement } from 'react'
import PluginContributionDialog from '@/features/plugins/PluginContributionDialog'
import PluginEventHistory from '@/features/plugins/PluginEventHistory'
import PluginSettingsDialog from '@/features/plugins/PluginSettingsDialog'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { PluginInfo, PluginInstallPreview, PluginUiView } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { localizedError } from '@/shared/i18n'
import { PluginCatalog } from './PluginCatalog'

const PluginsPanel = component<{ revision: number }>((scope, props) => {
  const { t, locale } = desktopStrings()
  const plugins = observableState<PluginInfo[]>([]),
    source = observableState(''),
    preview = observableState<PluginInstallPreview | null>(null),
    busy = observableState(''),
    failure = observableState<unknown>(null),
    localError = observableState('')
  const chosen = observableState<PluginInfo | null>(null),
    method = observableState(''),
    params = observableState('{}'),
    result = observableState<string | null>(null)
  const configuring = observableState<PluginInfo | null>(null)
  const contribution = observableState<PluginInfo | null>(null),
    contributionView = observableState<PluginUiView>('form')
  function openContribution(plugin: PluginInfo, view: PluginUiView) {
    contributionView.value = view
    contribution.value = plugin
  }
  function configure(plugin: PluginInfo) {
    if (plugin.manifest?.runtime?.kind === 'python' && plugin.manifest.contributions?.form)
      openContribution(plugin, 'form')
    else configuring.value = plugin
  }
  let generation = 0,
    disposed = false
  const error = derived(() =>
    localError.value ? t(localError.value) : failure.value ? errorMessage(failure.value) : '',
  )
  function safeHomepage(value: string | undefined): string | null {
    if (!value) return null
    try {
      const url = new URL(value)
      return url.protocol === 'http:' || url.protocol === 'https:'
        ? url.username || url.password
          ? null
          : value
        : null
    } catch {
      return null
    }
  }
  async function task(key: string, fn: () => Promise<void>) {
    if (busy.value) return
    busy.value = key
    failure.value = null
    localError.value = ''
    try {
      await fn()
    } catch (error) {
      failure.value = error
    } finally {
      busy.value = ''
    }
  }
  async function load() {
    if (!desktop) return
    const current = ++generation
    const previousFailure = failure.value
    try {
      const values = await api({ type: 'plugin_catalog' })
      if (current === generation && !disposed) {
        plugins.value = values
        if (failure.value === previousFailure) failure.value = null
      }
    } catch (error) {
      if (current === generation && !disposed) failure.value = error
    }
  }
  function releasePreview() {
    const previous = preview.value
    preview.value = null
    if (previous)
      void api({ type: 'discard_plugin_preview', args: { token: previous.token } }).catch((error) => {
        if (!disposed) failure.value = error
      })
  }
  async function review() {
    await task('preview', async () => {
      releasePreview()
      const value = await api({ type: 'preview_plugin', args: { source: source.value } })
      if (disposed) {
        await api({ type: 'discard_plugin_preview', args: { token: value.token } })
        return
      }
      preview.value = value
    })
  }
  async function install() {
    if (!preview.value) return
    await task('install', async () => {
      if (!preview.value) return
      await api({ type: 'install_plugin', args: { token: preview.value.token } })
      preview.value = null

      source.value = ''
      await load()
    })
  }
  async function toggle(plugin: PluginInfo) {
    await task(plugin.id, async () => {
      await api({
        type: 'set_plugin_enabled',
        args: { id: plugin.id, revision: plugin.revision, enabled: !plugin.enabled },
      })
      await load()
    })
  }
  async function remove(plugin: PluginInfo) {
    await task(plugin.id, async () => {
      await api({ type: 'uninstall_plugin', args: { id: plugin.id, revision: plugin.revision } })
      await load()
    })
  }
  function openRunner(plugin: PluginInfo) {
    chosen.value = plugin
    method.value =
      plugin.manifest?.capabilities[0] ?? (plugin.manifest?.runtime?.kind === 'python' ? 'plugin.state' : '')
    params.value = '{}'
    result.value = null
    failure.value = null
    localError.value = ''
  }
  async function invoke() {
    if (!chosen.value) return
    await task('invoke', async () => {
      let input: unknown
      try {
        input = JSON.parse(params.value)
      } catch {
        localError.value = 'pluginJsonError'
        return
      }
      if (!chosen.value) return
      const value = await api({
        type: 'invoke_plugin',
        args: { id: chosen.value.id, method: method.value, params: input },
      })
      result.value = JSON.stringify(value, null, 2)
    })
  }
  const size = (bytes: number) =>
    new Intl.NumberFormat(locale.value, { maximumFractionDigits: 1 }).format(bytes / 1024 / 1024)
  scope.watch(
    () => props.revision,
    () => void load(),
    { immediate: true },
  )
  scope.dispose(() => {
    disposed = true
    generation++
    releasePreview()
  })

  const renderContent = () =>
    createElement(PluginCatalog, {
      plugins: plugins.value,
      source: source.value,
      busy: busy.value,
      desktop,
      error: error.value,
      preview: preview.value,
      chosen: chosen.value,
      method: method.value,
      params: params.value,
      result: result.value,
      homepage: safeHomepage,
      localizeError: (code) => localizedError(code, t('pluginInvalid')),
      size,
      changeSource: (value) => {
        source.value = value
      },
      changeMethod: (value) => {
        method.value = value
      },
      changeParams: (value) => {
        params.value = value
      },
      contribution: openContribution,
      configure,
      review,
      closePreview: releasePreview,
      install,
      run: openRunner,
      closeRunner: () => {
        chosen.value = null
        failure.value = null
        localError.value = ''
      },
      invoke,
      toggle,
      remove,
      t,
    })
  return () => {
    const renderedConfiguring = configuring.value
    const renderedContribution = contribution.value
    const renderedContributionView = contributionView.value
    const renderedRevision = props.revision
    const renderedPlugins = plugins.value
    return (
      <>
        <div className={'shell-component'}>{renderContent()}</div>
        <PluginSettingsDialog
          plugin={renderedConfiguring}
          onClose={() => {
            configuring.value = null
          }}
          onSaved={load}
        />
        <PluginContributionDialog
          plugin={renderedContribution}
          view={renderedContributionView}
          onClose={() => {
            contribution.value = null
          }}
          onSaved={load}
        />
        <PluginEventHistory revision={renderedRevision} plugins={renderedPlugins} />
      </>
    )
  }
})
export default PluginsPanel
