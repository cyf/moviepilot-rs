import { createElement } from 'react'
import { api, errorMessage } from '@/shared/api/client'
import type { Job, StorageDeleteReview, StorageEntry, StorageRoot } from '@/shared/api/generated'
import { component, derived, desktopStrings, state as observableState } from '@/shared/controller'
import { displayPath } from '@/shared/path'
import { storageSize } from './format'
import { FileOperation } from './StorageOperation'

const StorageDialog = component<
  {
    kind: 'create' | 'rename' | 'delete'
    root: StorageRoot
    path: string
    entry: StorageEntry | null
  } & { onClose?: (...args: []) => unknown } & { onSaved?: (...args: [job: Job | null]) => unknown }
>((scope, props) => {
  const { t, locale } = desktopStrings()
  const name = observableState(props.kind === 'rename' ? (props.entry?.name ?? '') : '')
  const review = observableState<StorageDeleteReview | null>(null)
  const confirmed = observableState(false)
  const loading = observableState(false)
  const saving = observableState(false)
  const failure = observableState<unknown>(null)
  let disposed = false
  let version = 0
  const trash = derived(() => props.root.id.startsWith('alipan:'))
  const removeTitle = derived(() => t(trash.value ? 'storageTrash' : 'storageDelete'))
  const title = derived(() =>
    props.kind === 'delete' ? removeTitle.value : t(props.kind === 'create' ? 'storageNewFolder' : 'storageRename'),
  )
  const ready = derived(
    () =>
      !saving.value &&
      !loading.value &&
      (props.kind === 'delete' ? !!review.value && confirmed.value : !!name.value.trim()),
  )

  async function loadReview() {
    const current = ++version
    loading.value = true
    review.value = null
    confirmed.value = false
    failure.value = null
    try {
      const result = await api({
        type: 'preview_storage_delete',
        args: { request: { root_id: props.root.id, path: props.path, show_hidden: true } },
      })
      if (disposed || current !== version) return
      if (
        result.root_id !== props.root.id ||
        result.root_revision !== props.root.revision ||
        result.path !== props.path
      )
        throw { code: 'storage_changed', message: '' }
      review.value = result
    } catch (error) {
      if (!disposed && current === version) failure.value = error
    } finally {
      if (!disposed && current === version) loading.value = false
    }
  }
  async function submit() {
    if (!ready.value) return
    saving.value = true
    failure.value = null
    try {
      const root = { root_id: props.root.id, root_revision: props.root.revision }
      let job: Job | null = null
      if (props.kind === 'create') {
        await api({
          type: 'create_storage_directory',
          args: { request: { ...root, path: props.path, name: name.value.trim() } },
        })
      } else if (props.kind === 'rename' && props.entry) {
        await api({
          type: 'rename_storage_entry',
          args: { request: { ...root, path: props.path, revision: props.entry.revision, name: name.value.trim() } },
        })
      } else if (props.kind === 'delete' && review.value) {
        const snapshot = review.value
        job = await api({
          type: 'delete_storage_entry',
          args: {
            request: {
              root_id: snapshot.root_id,
              root_revision: snapshot.root_revision,
              path: snapshot.path,
              revision: snapshot.revision,
              confirmed: confirmed.value,
            },
          },
        })
      } else return
      if (!disposed) props.onSaved?.(job)
    } catch (error) {
      if (!disposed) {
        failure.value = error
        if (props.kind === 'delete') {
          review.value = null
          confirmed.value = false
        }
      }
    } finally {
      if (!disposed) saving.value = false
    }
  }
  function close() {
    if (!saving.value) props.onClose?.()
  }
  scope.mount(() => {
    if (props.kind === 'delete') void loadReview()
  })
  scope.dispose(() => {
    disposed = true
    version++
  })
  const renderContent = () => {
    const current = review.value
    const root = displayPath(props.root.path)
    return createElement(FileOperation, {
      title: title.value,
      path: props.path ? `${root} / ${props.path}` : root,
      name: {
        label: t(props.kind === 'create' ? 'storageNewFolderPrompt' : 'storageRenamePrompt'),
        value: name.value,
        change: (value) => {
          name.value = value
        },
      },
      removal:
        props.kind === 'delete'
          ? {
              prompt: t(trash.value ? 'storageTrashPrompt' : 'storageDeletePrompt', {
                name: props.entry?.name ?? props.path,
              }),
              loadingText: t('storageReviewLoading'),
              loading: loading.value,
              summary: current
                ? t('storageDeleteReview', {
                    files: t('storageFileCount', current.files),
                    directories: t('storageDirectoryCount', current.directories),
                    size: storageSize(current.bytes, locale.value),
                  })
                : '',
              confirmed: confirmed.value,
              confirmLabel: t(trash.value ? 'storageTrashConfirm' : 'storageDeleteConfirm'),
              setConfirmed: (value) => {
                confirmed.value = value
              },
              retry: loadReview,
              retryLabel: t('storageReviewAgain'),
              permanent: !trash.value,
            }
          : undefined,
      busy: saving.value,
      ready: ready.value,
      error: failure.value ? errorMessage(failure.value) : '',
      cancel: close,
      cancelLabel: t('cancel'),
      submit,
      submitLabel: props.kind === 'delete' ? removeTitle.value : t('save'),
    })
  }
  return () => {
    return <div>{renderContent()}</div>
  }
})
export default StorageDialog
