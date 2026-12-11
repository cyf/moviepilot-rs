import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { ModelConfig, ModelProtocol, ModelProvider } from '@/shared/api/generated'
import { component, desktopStrings, state as observableState } from '@/shared/controller'
import type { TranslationKey } from '@/shared/i18n'
import { ModelEditor, ModelSettingsView } from './ModelSettingsView'

const ModelSettings = component((scope) => {
  const { t, locale } = desktopStrings()
  const providers = observableState<ModelProvider[]>([]),
    draft = observableState<ModelConfig | null>(null),
    credential = observableState(''),
    clearCredential = observableState(false)
  const busy = observableState(''),
    error = observableState<unknown>(null),
    loaded = observableState(false),
    catalogs = observableState<Record<string, string[]>>({}),
    replies = observableState<Record<string, string>>({})
  const endpoints: Record<ModelProtocol, string> = {
    openai_responses: 'https://api.openai.com/v1',
    openai_chat: 'https://api.openai.com/v1',
    anthropic: 'https://api.anthropic.com/v1',
    gemini: 'https://generativelanguage.googleapis.com/v1beta',
  }
  function chooseProtocol(protocol: ModelProtocol) {
    if (!draft.value) return
    draft.value.protocol = protocol
    if (!draft.value.id && Object.values(endpoints).includes(draft.value.base_url))
      draft.value.base_url = endpoints[protocol]
  }
  const copy = <T,>(value: T): T => JSON.parse(JSON.stringify(value))
  async function task(name: string, action: () => Promise<void>) {
    if (busy.value) return
    busy.value = name
    error.value = null
    try {
      await action()
    } catch (e) {
      error.value = e
    } finally {
      busy.value = ''
    }
  }
  async function load() {
    await task('load', async () => {
      providers.value = await api({ type: 'model_providers' })
      loaded.value = true
    })
  }
  function edit(provider?: ModelProvider) {
    draft.value = provider
      ? copy(provider.config)
      : {
          id: '',
          revision: '',
          name: '',
          enabled: true,
          protocol: 'openai_responses',
          base_url: 'https://api.openai.com/v1',
          model: '',
          credential_required: true,
          max_output_tokens: 4096,
          stream: true,
        }
    credential.value = ''
    clearCredential.value = false
    error.value = null
  }
  function cancel() {
    draft.value = null
    credential.value = ''
    clearCredential.value = false
  }
  async function save() {
    if (!draft.value) return
    await task('save', async () => {
      if (!draft.value) return
      await api({
        type: 'save_model_provider',
        args: { config: copy(draft.value), credential: clearCredential.value ? '' : credential.value || null },
      })
      providers.value = await api({ type: 'model_providers' })
      cancel()
    })
  }
  async function remove(provider: ModelProvider) {
    if (!confirm(t('assistantDeleteModelConfirm'))) return
    await task('delete', async () => {
      await api({ type: 'delete_model_provider', args: { id: provider.config.id, revision: provider.config.revision } })
      providers.value = await api({ type: 'model_providers' })
      if (draft.value?.id === provider.config.id) cancel()
    })
  }
  async function catalog(provider: ModelProvider) {
    await task('catalog', async () => {
      catalogs.value[provider.config.id] = await api({ type: 'model_catalog', args: { id: provider.config.id } })
    })
  }
  async function test(provider: ModelProvider) {
    await task('test', async () => {
      const result = await api({ type: 'test_model_provider', args: { id: provider.config.id } })
      replies.value[provider.config.id] = result.reply
    })
  }
  scope.dispose(() => {
    credential.value = ''
  })
  const renderContent = () => {
    const language = locale.value
    const model = draft.value
    const translate = (key: TranslationKey, params: Record<string, string | number> = {}) =>
      t(key, params, { locale: language })
    return createElement(ModelSettingsView, {
      available: desktop,
      busy: !!busy.value,
      loaded: loaded.value,
      providers: providers.value,
      error: error.value ? errorMessage(error.value) : '',
      replies: { ...replies.value },
      catalogs: { ...catalogs.value },
      open: () => {
        if (desktop && !loaded.value) void load()
      },
      refresh: load,
      edit,
      catalog,
      test,
      remove,
      editor:
        model &&
        createElement(ModelEditor, {
          draft: { ...model },
          busy: !!busy.value,
          endpoints,
          catalog: catalogs.value[model.id] ?? [],
          credentials: {
            key: credential.value,
            clear: clearCredential.value,
            changeKey: (value) => {
              credential.value = value
            },
            changeClear: (value) => {
              clearCredential.value = value
            },
          },
          update: (patch) => {
            if (draft.value) draft.value = { ...draft.value, ...patch }
          },
          chooseProtocol,
          submit: save,
          cancel,
          t: translate,
        }),
      t: translate,
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default ModelSettings
