import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { PluginConfiguration, PluginInfo, PluginText } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { PluginSettings } from './PluginSettings'

const PluginSettingsDialog = component<
  { plugin: PluginInfo | null } & { onClose?: (...args: []) => unknown } & { onSaved?: (...args: []) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const configuration = observableState<PluginConfiguration | null>(null)
  const values = observableState<PluginConfiguration['values']>({}),
    secrets = observableState<Record<string, string>>({}),
    cleared = observableState<Record<string, boolean>>({})
  const loading = observableState(false),
    saving = observableState(false),
    resetting = observableState(false),
    failure = observableState<unknown>(null)
  let generation = 0
  const text = (value: PluginText) => (locale.value === 'zh-Hans' && value['zh-Hans'] ? value['zh-Hans'] : value.en)
  const invalid = derived(() =>
    configuration.value?.fields
      .filter((field) => configuration.value?.invalid_fields.includes(field.key))
      .map((field) => text(field.label))
      .join(' · '),
  )
  function discard() {
    generation++
    configuration.value = null
    values.value = {}
    secrets.value = {}
    cleared.value = {}
    failure.value = null
    props.onClose?.()
  }
  async function load() {
    const plugin = props.plugin
    if (!plugin) return
    const current = ++generation
    loading.value = true
    failure.value = null
    configuration.value = null
    secrets.value = {}
    cleared.value = {}
    try {
      const value = await api({ type: 'plugin_configuration', args: { id: plugin.id } })
      if (current !== generation) return
      configuration.value = value
      values.value = { ...value.values }
    } catch (error) {
      if (current === generation) failure.value = error
    } finally {
      if (current === generation) loading.value = false
    }
  }
  async function save() {
    const value = configuration.value
    if (!value || saving.value) return
    saving.value = true
    failure.value = null
    const edits: Record<string, string | null> = {}
    for (const field of value.fields.filter((field) => field.kind === 'secret')) {
      if (cleared.value[field.key]) edits[field.key] = null
      else if (secrets.value[field.key]) edits[field.key] = secrets.value[field.key]
    }
    try {
      await api({
        type: 'save_plugin_configuration',
        args: {
          configuration: {
            plugin_id: value.plugin_id,
            installation_revision: value.installation_revision,
            revision: value.revision,
            values: { ...values.value },
            secrets: edits,
          },
        },
      })
      secrets.value = {}
      cleared.value = {}
      props.onSaved?.()
      discard()
    } catch (error) {
      failure.value = error
    } finally {
      saving.value = false
    }
  }
  async function reset() {
    const value = configuration.value
    if (!value || saving.value || resetting.value) return
    resetting.value = true
    failure.value = null
    try {
      const next = await api({
        type: 'reset_plugin_configuration',
        args: {
          id: value.plugin_id,
          installation_revision: value.installation_revision,
          revision: value.revision,
        },
      })
      configuration.value = next
      values.value = { ...next.values }
      secrets.value = {}
      cleared.value = {}
    } catch (error) {
      failure.value = error
    } finally {
      resetting.value = false
    }
  }
  scope.watch(
    () => props.plugin,
    (plugin) => {
      if (!plugin) {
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

  const renderContent = () =>
    createElement(PluginSettings, {
      plugin: props.plugin,
      configuration: configuration.value,
      values: { ...values.value },
      secrets: { ...secrets.value },
      cleared: { ...cleared.value },
      loading: loading.value,
      saving: saving.value,
      resetting: resetting.value,
      invalid: invalid.value,
      error: failure.value ? errorMessage(failure.value) : '',
      text,
      changeValue: (key, value) => {
        values.value[key] = value
      },
      changeSecret: (key, value) => {
        secrets.value[key] = value
      },
      clearSecret: (key, value) => {
        cleared.value[key] = value
        secrets.value[key] = ''
      },
      reload: load,
      reset,
      close: discard,
      save,
      t,
    })
  return () => {
    return <div className={'shell-component'}>{renderContent()}</div>
  }
})
export default PluginSettingsDialog
