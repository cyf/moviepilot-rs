import { api } from '@/shared/api/client'
import type { StorageRoot } from '@/shared/api/generated'

export function remoteConnectionId(root: string) {
  return root.slice(root.indexOf(':') + 1)
}

export function listStorage(root: StorageRoot, path: string, showHidden: boolean) {
  return root.kind === 'remote'
    ? api({
        type: 'storage_remote_list',
        args: { request: { connection_id: remoteConnectionId(root.id), path } },
      })
    : api({
        type: 'storage_list',
        args: { request: { root_id: root.id, path, show_hidden: showHidden } },
      })
}
