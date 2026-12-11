import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { BackupState, BackupVerification, DatabaseBackup } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { localizedError, stateKeys } from '@/shared/i18n'
import { BackupView, type PolicyDraft } from './BackupView'
import ProfileTransferPanel from './ProfileTransferPanel'

const DatabaseBackupPanel = component<{ onImported?: (...args: []) => unknown }>((scope, props) => {
  const { t, locale } = desktopStrings()
  const state = observableState<BackupState | null>(null),
    items = observableState<DatabaseBackup[]>([])
  const draft = observableState<PolicyDraft>({
    enabled: false,
    on_upgrade: true,
    cron: '0 3 * * *',
    retention_days: 30,
    max_count: 30,
    directory: null,
  })
  const revision = observableState(''),
    dirty = observableState(false),
    busy = observableState(false),
    loading = observableState(false),
    saved = observableState(false)
  const page = observableState(1),
    total = observableState(0),
    failure = observableState<unknown>(null),
    stateFailure = observableState<unknown>(null),
    listFailure = observableState<unknown>(null)
  const verified = observableState<Record<string, BackupVerification>>({})
  const pages = derived(() => Math.max(1, Math.ceil(total.value / 20)))
  const running = derived(() => state.value?.last_job?.state === 'running')
  let disposed = false,
    listVersion = 0,
    stateVersion = 0
  const date = (value: string) => new Date(value).toLocaleString(locale.value)
  function formatSize(bytes: number) {
    const unit = bytes > 0 ? Math.min(4, Math.floor(Math.log(bytes) / Math.log(1024))) : 0
    return `${new Intl.NumberFormat(locale.value, { maximumFractionDigits: unit ? 1 : 0 }).format(bytes / 1024 ** unit)} ${['B', 'KB', 'MB', 'GB', 'TB'][unit]}`
  }
  async function loadState(reload = false) {
    const version = ++stateVersion
    try {
      const result = await api({ type: 'database_backup_state' })
      if (disposed || version !== stateVersion || !result?.policy) return
      state.value = result
      stateFailure.value = null
      if (reload || !dirty.value) {
        draft.value = structuredClone(result.policy)
        revision.value = result.revision
        dirty.value = false
      }
    } catch (error) {
      if (!disposed && version === stateVersion) stateFailure.value = error
    }
  }
  async function loadList(number = page.value) {
    const version = ++listVersion
    loading.value = true
    try {
      const result = await api({ type: 'database_backups', args: { page: number } })
      if (disposed || version !== listVersion || !result?.items) return
      const last = Math.max(1, Math.ceil(result.total / 20))
      if (number > last) {
        void loadList(last)
        return
      }
      items.value = result.items
      page.value = result.page
      total.value = result.total
      listFailure.value = null
    } catch (error) {
      if (!disposed && version === listVersion) listFailure.value = error
    } finally {
      if (!disposed && version === listVersion) loading.value = false
    }
  }
  async function refresh() {
    await Promise.allSettled([loadState(), loadList()])
  }
  async function action(work: () => Promise<void>) {
    if (busy.value) return
    busy.value = true
    failure.value = null
    saved.value = false
    try {
      await work()
    } catch (error) {
      if (!disposed) failure.value = error
    } finally {
      if (!disposed) busy.value = false
    }
  }
  async function save() {
    await action(async () => {
      const { retention_days, max_count, directory } = draft.value
      if (retention_days === '' || max_count === '') return
      ++stateVersion
      const result = await api({
        type: 'save_database_backup_policy',
        args: {
          policy: {
            ...draft.value,
            retention_days,
            max_count,
            ...(directory != null ? { directory: directory.trim() || null } : {}),
          },
          revision: revision.value,
        },
      })
      if (disposed) return
      state.value = result
      draft.value = structuredClone(result.policy)
      revision.value = result.revision
      dirty.value = false
      saved.value = true
    })
  }
  async function create() {
    await action(async () => {
      await api({ type: 'start_database_backup' })
      await refresh()
    })
  }
  async function verify(item: DatabaseBackup) {
    await action(async () => {
      const result = await api({ type: 'verify_database_backup', args: { name: item.name } })
      if (!disposed) verified.value[item.name] = result
    })
  }
  async function remove(item: DatabaseBackup) {
    await action(async () => {
      await api({ type: 'delete_database_backup', args: { name: item.name, confirmed: true } })
      delete verified.value[item.name]
      await loadList()
    })
  }
  async function cancel() {
    await action(async () => {
      if (state.value?.last_job) await api({ type: 'cancel_job', args: { id: state.value.last_job.id } })
      await refresh()
    })
  }
  async function reloadPolicy() {
    saved.value = false
    failure.value = null
    await loadState(true)
  }
  void refresh()
  const timer = setInterval(() => {
    if (running.value && !busy.value) void refresh()
  }, 1000)
  scope.dispose(() => {
    disposed = true
    stateVersion++
    listVersion++
    clearInterval(timer)
  })

  function change(patch: Partial<PolicyDraft>) {
    Object.assign(draft.value, patch)
    dirty.value = true
    saved.value = false
  }

  const renderContent = () =>
    createElement(BackupView, {
      state: state.value,
      draft: { ...draft.value },
      items: items.value,
      verified: { ...verified.value },
      jobStatus: state.value?.last_job ? t(stateKeys[state.value.last_job.state] || 'statusUnknown') : '',
      jobError: state.value?.error_code ? localizedError(state.value.error_code, t('actionFailed')) : '',
      page: page.value,
      pages: pages.value,
      busy: busy.value,
      running: running.value,
      loading: loading.value,
      saved: saved.value,
      error:
        failure.value || stateFailure.value || listFailure.value
          ? errorMessage(failure.value || stateFailure.value || listFailure.value)
          : '',
      listFailed: !!listFailure.value,
      date,
      size: formatSize,
      change,
      save,
      reloadPolicy,
      refresh,
      create,
      cancel,
      verify,
      remove,
      loadPage: loadList,
      t,
    })
  return () => {
    return (
      <section aria-label={t('databaseBackups')} className={'backup-panel'}>
        <div className={'shell-component'}>{renderContent()}</div>
        <ProfileTransferPanel
          onImported={() => {
            props.onImported?.()
          }}
        />
      </section>
    )
  }
})
export default DatabaseBackupPanel
