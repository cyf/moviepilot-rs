import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { PluginEventDelivery, PluginEventPage, PluginEventResolution, PluginInfo } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { localizedError } from '@/shared/i18n'
import { PluginEvents } from './PluginEvents'

const PluginEventHistory = component<{ revision: number; plugins: PluginInfo[] }>((scope, props) => {
  const { t, locale } = desktopStrings()
  const history = observableState<PluginEventPage>({ items: [], page: 1, pages: 1, total: 0 }),
    filter = observableState(''),
    busy = observableState(false),
    failure = observableState<unknown>(null),
    processed = observableState(false)
  let generation = 0,
    disposed = false
  const choices = derived(() =>
    Array.from(
      new Map([
        ...props.plugins.map((plugin) => [plugin.id, plugin.manifest?.name ?? plugin.id] as const),
        ...history.value.items.map((delivery) => [delivery.plugin_id, delivery.plugin_name] as const),
      ]).entries(),
    ).sort((a, b) => a[1].localeCompare(b[1], locale.value)),
  )
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  async function load(page = history.value.page) {
    if (!desktop) return
    const current = ++generation
    try {
      const value = await api({ type: 'plugin_event_history', args: { plugin_id: filter.value || null, page } })
      if (current === generation && !disposed) {
        history.value = value
        failure.value = null
      }
    } catch (error) {
      if (current === generation && !disposed) failure.value = error
    }
  }
  async function decide(delivery: PluginEventDelivery, resolution: PluginEventResolution) {
    if (busy.value) return
    busy.value = true
    failure.value = null
    try {
      await api({
        type: 'resolve_plugin_event',
        args: { id: delivery.id, revision: delivery.revision, resolution, confirmed: true },
      })
      await load()
    } catch (error) {
      failure.value = error
    } finally {
      busy.value = false
    }
  }
  async function processQueued() {
    if (busy.value || !desktop) return
    busy.value = true
    failure.value = null
    processed.value = false
    try {
      await api({ type: 'process_plugin_events' })
      processed.value = true
      await load(1)
    } catch (error) {
      failure.value = error
    } finally {
      busy.value = false
    }
  }
  scope.watch(
    () => props.revision,
    () => void load(),
    { immediate: true },
  )
  scope.watch(filter, () => void load(1))
  scope.dispose(() => {
    disposed = true
    generation++
  })

  const renderContent = () =>
    createElement(PluginEvents, {
      history: history.value,
      choices: choices.value,
      filter: filter.value,
      busy: busy.value,
      desktop,
      error: failure.value ? errorMessage(failure.value) : '',
      processed: processed.value,
      date,
      errorText: (code) => localizedError(code, t('pluginInvalid')),
      attemptsText: (count) => t('pluginEventAttempts', count),
      changeFilter: (value) => {
        filter.value = value
      },
      reload: () => load(),
      processQueued,
      go: load,
      decide,
      t,
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default PluginEventHistory
