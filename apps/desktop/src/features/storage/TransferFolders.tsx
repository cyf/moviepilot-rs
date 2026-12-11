import { Button, Field, MessageBar, MessageBarBody, Select, Spinner } from '@fluentui/react-components'
import { ArrowUpRegular } from '@fluentui/react-icons'
import { useEffect, useState } from 'react'
import { errorMessage } from '@/shared/api/client'
import type { StoragePage, StorageRoot } from '@/shared/api/generated'
import type { TranslationKey } from '@/shared/i18n'
import { listStorage } from './list'

export function TransferFolders({
  root,
  choose,
  t,
}: {
  root: StorageRoot
  choose: (path: string) => void
  t: (key: TranslationKey) => string
}) {
  const [path, setPath] = useState('')
  const [page, setPage] = useState<StoragePage>()
  const [failure, setFailure] = useState<unknown>(null)
  const [retry, setRetry] = useState(0)

  useEffect(() => {
    let active = true
    void listStorage(root, path, false)
      .then((next) => {
        if (!active) return
        if (next.root.id !== root.id || next.root.revision !== root.revision) {
          setFailure({ code: 'storage_changed' })
          return
        }
        setPage(next)
      })
      .catch((error: unknown) => {
        if (active) setFailure(error)
      })
    return () => {
      active = false
    }
  }, [root, path, retry])

  function browse(next: string) {
    setPage(undefined)
    setFailure(null)
    setPath(next)
  }

  const folders = page?.entries.filter((entry) => entry.kind === 'directory' && !entry.hidden && entry.revision)
  return (
    <div className="storage-transfer-folders">
      <div className="storage-transfer-folder-actions">
        <Button
          type="button"
          icon={<ArrowUpRegular />}
          disabled={!path}
          onClick={() => browse(path.slice(0, Math.max(0, path.lastIndexOf('/'))))}
        >
          {t('storageParentFolder')}
        </Button>
        <span className="storage-operation-path">{page?.path || path || '/'}</span>
        <Button type="button" disabled={!page || !!failure} onClick={() => page && choose(page.path)}>
          {t('storageUseFolder')}
        </Button>
      </div>
      {failure != null ? (
        <>
          <MessageBar intent="error" role="alert">
            <MessageBarBody>{errorMessage(failure)}</MessageBarBody>
          </MessageBar>
          <Button
            type="button"
            onClick={() => {
              setFailure(null)
              setRetry((value) => value + 1)
            }}
          >
            {t('browseRetry')}
          </Button>
        </>
      ) : page ? (
        <>
          {folders?.length ? (
            <Field label={t('storageOpenFolder')}>
              <Select value="" onChange={(_, data) => browse(data.value)}>
                <option value="" disabled>
                  {t('storageChooseSubfolder')}
                </option>
                {folders.map((entry) => (
                  <option key={entry.path} value={entry.path}>
                    {entry.name}
                  </option>
                ))}
              </Select>
            </Field>
          ) : (
            <span className="storage-operation-path">{t('storageNoSubfolders')}</span>
          )}
          {page.truncated && <span className="storage-operation-path">{t('storageTruncated')}</span>}
        </>
      ) : (
        <Spinner size="tiny" label={t('loading')} />
      )}
    </div>
  )
}
