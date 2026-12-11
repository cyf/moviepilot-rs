import { createElement } from 'react'
import { api, desktop, errorMessage } from '@/shared/api/client'
import type { MediaServerConfig, ServerLibrary } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import type { TranslationKey } from '@/shared/i18n'
import { MediaServerConnections, MediaServerEditor } from './MediaServerConnections'
import { loadMediaServers, mediaServers } from './server-connections'

const MediaServerConnectionsPanel = component((scope) => {
  const { t, locale } = desktopStrings()
  const draft = observableState<MediaServerConfig | null>(null),
    token = observableState(''),
    clearToken = observableState(false)
  const login = observableState({ username: '', password: '', access_code: '' })
  const isTrime = derived(() => draft.value?.kind === 'trimemedia')
  const usesLogin = derived(
    () => isTrime.value || ['zspace', 'ugreen', 'ugreen_internal'].includes(draft.value?.kind ?? ''),
  )
  const editingLogin = derived(() => usesLogin.value && Object.values(login.value).some(Boolean))
  const incompleteLogin = derived(() => editingLogin.value && (!login.value.username.trim() || !login.value.password))
  const suppliedCredentials = derived(() => (usesLogin.value ? editingLogin.value : !!token.value))
  function clearCredentialInputs() {
    token.value = ''
    login.value = { username: '', password: '', access_code: '' }
  }
  const failure = observableState<unknown>(null),
    busy = observableState(false),
    tested = observableState<string | null>(null),
    libraries = observableState<ServerLibrary[]>([])
  const allLibraries = observableState(true)
  function changeSelection() {
    if (draft.value) draft.value.sync_libraries = allLibraries.value ? [] : libraries.value.map((item) => item.id)
  }
  const saved = derived(() => mediaServers.value.find((item) => item.config.id === draft.value?.id))
  const canLoad = derived(
    () =>
      !!draft.value?.id &&
      draft.value.enabled &&
      saved.value?.config.url === draft.value.url &&
      saved.value?.config.kind === draft.value.kind &&
      !suppliedCredentials.value &&
      !clearToken.value,
  )
  let disposed = false
  scope.dispose(() => {
    disposed = true
    clearCredentialInputs()
  })
  async function task(work: () => Promise<void>) {
    if (busy.value) return
    busy.value = true
    failure.value = null
    tested.value = null
    try {
      await work()
    } catch (error) {
      if (!disposed) failure.value = error
    } finally {
      if (!disposed) busy.value = false
    }
  }
  function edit(config?: MediaServerConfig) {
    draft.value = config
      ? JSON.parse(JSON.stringify(config))
      : {
          id: '',
          revision: '',
          name: '',
          kind: 'jellyfin',
          url: '',
          enabled: true,
          sync_enabled: false,
          sync_interval_minutes: 30,
          sync_libraries: [],
        }
    clearCredentialInputs()
    clearToken.value = false
    libraries.value = []
    allLibraries.value = !config?.sync_libraries.length
    failure.value = null
  }
  async function save() {
    if (
      !draft.value ||
      (!allLibraries.value && !draft.value.sync_libraries.length) ||
      (!clearToken.value && incompleteLogin.value)
    )
      return
    const config = JSON.parse(JSON.stringify(draft.value)) as MediaServerConfig
    let credential: string | null = null
    if (clearToken.value) credential = ''
    else if (suppliedCredentials.value)
      credential = usesLogin.value
        ? JSON.stringify({
            username: login.value.username.trim(),
            password: login.value.password,
            ...(isTrime.value ? { access_code: login.value.access_code } : {}),
          })
        : token.value
    await task(async () => {
      await api({
        type: 'save_media_server_connection',
        args: { config, token: credential },
      })
      clearCredentialInputs()
      clearToken.value = false
      if (!disposed) draft.value = null
      await loadMediaServers()
    })
  }
  async function remove(config: MediaServerConfig) {
    if (!window.confirm(t('serverDeleteConfirm', { name: config.name }))) return
    await task(async () => {
      await api({ type: 'delete_media_server_connection', args: { id: config.id, revision: config.revision } })
      await loadMediaServers()
    })
  }
  async function test(id: string) {
    await task(async () => {
      await api({ type: 'test_media_server_connection', args: { id } })
      if (!disposed) tested.value = id
    })
  }
  async function loadLibraries() {
    if (!draft.value || !canLoad.value) return
    const id = draft.value.id
    await task(async () => {
      const result = await api({ type: 'media_server_libraries', args: { id } })
      if (!disposed && draft.value?.id === id) libraries.value = result
    })
  }
  scope.mount(() => {
    if (desktop) void task(loadMediaServers)
  })
  const renderContent = () => {
    const language = locale.value
    const translate = (key: TranslationKey, params: Record<string, string | number> = {}) =>
      t(key, params, { locale: language })
    const config = draft.value
    const update = (values: Partial<MediaServerConfig>) => {
      if (draft.value) draft.value = { ...draft.value, ...values }
    }
    return createElement(MediaServerConnections, {
      servers: mediaServers.value,
      busy: busy.value,
      tested: tested.value,
      error: failure.value ? errorMessage(failure.value) : '',
      edit,
      test,
      remove,
      retry: () => void task(loadMediaServers),
      t: translate,
      editing:
        config &&
        createElement(MediaServerEditor, {
          draft: config,
          busy: busy.value,
          canSave:
            (allLibraries.value || !!config.sync_libraries.length) && (clearToken.value || !incompleteLogin.value),
          credentials: {
            usesLogin: usesLogin.value,
            editingLogin: editingLogin.value,
            token: token.value,
            setToken: (value) => {
              token.value = value
            },
            clear: clearToken.value,
            saved: saved.value?.credential_saved ?? false,
            setClear: (value) => {
              clearToken.value = value
            },
            login: login.value,
            changeLogin: (values) => {
              login.value = { ...login.value, ...values }
            },
          },
          library: {
            items: libraries.value,
            all: allLibraries.value,
            setAll: (value) => {
              allLibraries.value = value
              changeSelection()
            },
            canLoad: canLoad.value,
            load: loadLibraries,
          },
          update,
          changeProvider: (kind) => {
            update({ kind })
            clearCredentialInputs()
          },
          cancel: () => {
            draft.value = null
            clearCredentialInputs()
          },
          submit: save,
          t: translate,
        }),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default MediaServerConnectionsPanel
